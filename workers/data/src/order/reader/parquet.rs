//! Read the admitted file in memory. Only the overlap with the requested
//! window leaves the reader. Offsets exclude page headers and length words.
mod layout;
use super::{Error, Range, Result, charge, require, reserve};
use crate::shards::{GROUP, SCHEMA, metadata_bytes};
use mf_types::records::Shard;
use parquet::{
    basic::{Compression, Encoding},
    column::reader::ColumnReader,
    data_type::ByteArray,
    file::{
        FOOTER_SIZE,
        metadata::FooterTail,
        reader::{FileReader, SerializedFileReader},
    },
    schema::parser::parse_message_type,
};

pub(super) fn copy(
    file: Vec<u8>,
    shard: &Shard,
    range: Range<u64>,
    out: &mut Vec<u8>,
    mut free: usize,
) -> Result<()> {
    let invalid = |_| Error::Invalid("a readable Parquet fragment column");
    // Read the fixed-size tail before asking Parquet to allocate its
    // schema and row groups. Keep space for the serialized footer and
    // its decoded form while the column reader is live.
    let tail = file
        .last_chunk::<FOOTER_SIZE>()
        .ok_or(Error::Invalid("a Parquet footer"))?;
    let tail = FooterTail::try_new(tail).map_err(invalid)?;
    require(!tail.is_encrypted_footer(), "a plain Parquet footer")?;
    let footer = tail.metadata_length();
    require(
        footer <= file.len() - FOOTER_SIZE,
        "the Parquet footer length",
    )?;
    let (data, meta) = file.split_at(file.len() - FOOTER_SIZE - footer);
    layout::check(data, &meta[..footer], shard.spans.len())?;
    let length = range.end.checked_sub(range.start).ok_or(Error::Limit)?;
    if length > (out.capacity() - out.len()) as u64 {
        return Err(Error::Limit);
    }
    let destination = out.len() + length as usize;
    charge(&mut free, footer)?;
    charge(&mut free, crate::shards::SHARED_OWNER)?;
    let metadata = metadata_bytes(shard.spans.len()).ok_or(Error::Limit)?;
    charge(&mut free, metadata)?;
    charge(&mut free, size_of::<ColumnReader>())?;
    let mut value = reserve::<ByteArray>(&mut free, 1)?;
    let reader = SerializedFileReader::new(bytes::Bytes::from(file)).map_err(invalid)?;
    if reader.metadata().memory_size() > metadata {
        return Err(Error::Limit);
    }
    let meta = reader.metadata().file_metadata();
    require(
        meta.version() == 1
            && meta.created_by() == Some("ParquetProfile@1")
            && meta.key_value_metadata().is_none()
            && meta.schema() == &parse_message_type(SCHEMA).map_err(invalid)?
            && meta.num_rows() == shard.spans.len() as i64
            && reader.num_row_groups() == shard.spans.len().div_ceil(GROUP),
        "the admitted Parquet profile and span count",
    )?;
    for (index, spans) in shard.spans.chunks(GROUP).enumerate() {
        let group = reader.get_row_group(index).map_err(invalid)?;
        let info = group.metadata();
        require(
            info.num_columns() == 1 && info.num_rows() == spans.len() as i64,
            "the Parquet row group size",
        )?;
        let column = info.column(0);
        require(
            column.num_values() == info.num_rows()
                && column.compression() == Compression::UNCOMPRESSED
                && column.dictionary_page_offset().is_none()
                && column.statistics().is_none()
                && column.column_index_offset().is_none()
                && column.offset_index_offset().is_none()
                && column.bloom_filter_offset().is_none()
                && column
                    .encodings()
                    .all(|e| matches!(e, Encoding::PLAIN | Encoding::RLE)),
            "the plain uncompressed Parquet column",
        )?;
        let ColumnReader::ByteArrayColumnReader(mut rows) =
            group.get_column_reader(0).map_err(invalid)?
        else {
            return Err(Error::Invalid("a required binary column"));
        };
        for span in spans {
            value.clear();
            require(
                rows.read_records(1, None, None, &mut value)
                    .map_err(invalid)?
                    == (1, 1, 1)
                    && value[0].len() as u64 == span.length,
                "one Parquet fragment of the recorded length",
            )?;
            let start = range.start.max(span.shard_offset);
            let end = range.end.min(span.shard_offset + span.length);
            if start < end {
                if end - start > (destination - out.len()) as u64 {
                    return Err(Error::Limit);
                }
                out.extend_from_slice(
                    &value[0].data()
                        [(start - span.shard_offset) as usize..(end - span.shard_offset) as usize],
                );
            }
        }
        value.clear();
        require(
            rows.read_records(1, None, None, &mut value)
                .map_err(invalid)?
                == (0, 0, 0),
            "the end of the Parquet row group",
        )?;
    }
    require(out.len() == destination, "the complete Parquet range")
}

#[cfg(test)]
mod tests;
