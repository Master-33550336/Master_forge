//! Read the admitted file in memory. Only the overlap with the requested
//! window leaves the reader. Offsets exclude page headers and length words.
use super::{Error, Range, Result, require, reserve};
use crate::shards::{GROUP, SCHEMA};
use mf_types::records::Shard;
use parquet::{
    basic::{Compression, Encoding},
    column::reader::ColumnReader,
    data_type::ByteArray,
    file::reader::{FileReader, SerializedFileReader},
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
    let mut value = reserve::<ByteArray>(&mut free, 1)?;
    let reader = SerializedFileReader::new(bytes::Bytes::from(file)).map_err(invalid)?;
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
    Ok(())
}
