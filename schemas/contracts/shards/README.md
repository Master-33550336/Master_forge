# Shards and components, version 1

Use the contract tuple encoding and the shards family digest. Resolve every
object ID against its complete immutable bytes before use.

## Component identity

The following objects are bare lists and a tuple. Do not prepend a record
name or wrap a list in another tuple. Use blob object IDs throughout.

1. Encode the population as `*PopulationEntry`. Each tuple names the
   DataManifest by ID, the existing Occurrence and a u64 start. Enumerate
   in frozen manifest and record order, then by increasing start within a
   record. Preserve the supplied order, skipping rejected and quarantined
   occurrences. A whole record starts at zero. Check the population against
   the manifests and the window rules before use.
2. Encode the eligible table as `*u64`. Entries are zero-based positions
   in that population, strictly increasing by numeric value. Refuse
   `IndexOutsidePopulation` for an index at or beyond the population size.
   Refuse `IndexOutOfOrder` for a repeated or decreasing index. Never sort,
   deduplicate or repair the input. An empty table requires zero weight.
3. Encode ComponentIds with the population ID first and the table ID second.
   Its blob ID is the component identity. Bind the segment's index_table
   to the same table ID and units to the table length. In shuffled mode, shuffle positions
   in the table before looking up population indices.

## Shard spans

Keep the existing Shard, Representation and RecordSpan fields. Shard.content
is the blob ID of all stored shard bytes. Verify it before use.

* Parquet has one required Binary column. Each value is the normalized
  fragment for one span, in manifest order. Measure shard_offset and
  elements in the concatenation of the values, excluding length prefixes,
  headers and all other file overhead. Measure record_offset and length
  in normalized payload bytes. Match each value's byte length to its span.
* U16 and U32 are raw little-endian token words. Measure both offsets,
  length and elements in tokens. Check the byte count against elements
  times the word width without overflow.
* In either representation, [raw_start, raw_end) gives the original row's
  byte range in its source, including delimiters. Keep that range and
  occurrence across fragments. An accepted empty row has one zero-length
  span and, in Parquet, one present empty value.

Check contiguous offsets from zero within each shard and each record.
Reset shard_offset at a shard boundary and carry record_offset across it
when a record continues. Check lengths, totals and complete coverage
against the accepted records before exposing any window. Refuse gaps,
overlaps, overflow and mismatched values or spans.

## ParquetProfile@1

Require the exact profile record for Parquet. Its literal fields, including
numbers, are exact ASCII. Each disabled flag is a single zero byte. Refuse
other versions or settings. Keep the profile outside the shard bytes.

Use Rust parquet =57.3.3 without default features or codecs. Use
SerializedFileWriter with writer version PARQUET_1_0 and created_by
`ParquetProfile@1`. The entire schema is `message schema { REQUIRED
BYTE_ARRAY fragment; }`, without annotations or field IDs.

Set the properties explicitly. Use PLAIN, dictionary disabled, compression
UNCOMPRESSED and statistics NONE. Omit column and offset indexes, bloom
filters and all key-value metadata. Set the data page size limit to
1,048,576 bytes, the page row limit to 65,536 and the internal write batch
size to 1,024 values. Partition each shard from its first span into groups
of 65,536 spans. Only the last group may be short. Issue one write_batch
call per group, then close the column and group. Close the file after the
last group.

The pinned writer must reproduce the exact file bytes on repeat and across
macOS and Linux. Keep a small exact file vector and compare a second write.
Independent checks compare decoded values and spans. A change of writer
or crate requires ParquetProfile@2 and new IDs. Keep old objects readable
under their original profile.
