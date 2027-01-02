# Data recipes and evidence

Use the contract tuple format and the recipe family digest. Each named
record below has version 1. References are blob object IDs of the exact
versioned bytes. Supply the frozen source and recipe blobs by assignment.
Only the sandboxed worker parses external bytes. The core checks references
and metadata, including on reuse.

## Permission and inputs

Purpose@1 binds the exact text to its stable u64 ID. The two entries come
from the data supply requirement for training and evaluation data.

| Text | ID | Use |
| --- | --- | --- |
| training | 1 | Supply training data |
| evaluation | 2 | Supply evaluation data |

Refuse unknown text, unknown IDs and mismatched pairs. Never derive IDs by
hashing. Check every declared purpose against the registry before use.
Unlicensed data may be inspected only. The composition root binds the
purpose and approved locality to each call. Recheck grants, inherited
constraints and locality at dispatch and before release. Keep grants and
contamination receipts outside the manifest identity.

Before use the core requires the produced DataManifest's sources, transforms,
framing, ordered_schema, normalization, supplied_order, validation.tolerance
and shard_plan to equal the ManifestSpec inputs byte for byte. One source
per revision and split. The worker recomputes counts and shards. Record supplied transforms
in order, including version, implementation, settings and any tokenizer or
encoder. The only registered decoding transform is csv→numeric/1, identified
by its exact version text. Normalization@1 registers only identity. Refuse
unknown recipes by name.

## Shard plan

Include the complete ShardPlan@1 in both records. Follow data/README.md
for the checks and named refusals. Use a positive max_elements. Only
Parquet takes a profile, the blob ID of ParquetProfile@1. Record data
requires Parquet. U16 and U32 require matching numeric words, one token
per element. Cut accepted rows in supplied order at exactly max_elements
payload bytes for Parquet or tokens for U16 and U32. Keep offsets
contiguous across a cut within a row. An empty row gets one zero-length
span, in the next shard if the previous shard is full. Check each cut
again from the agreed plan and spans before use.

## Framing and schema

Match OrderedSchema to the decoded records. Refuse every other pairing.

| Framing | Decoding transform | OrderedSchema |
| --- | --- | --- |
| TextLines, absent header | none | Text |
| TextLines, present header | csv→numeric/1 | Numeric |
| Numeric | none | Numeric with identical dtype and shape |
| Structured | none | Fields with at least one field |

* TextLines uses LF. CR is legal only in CRLF. A lone CR anywhere in a
  row, including at the end of input, makes the text malformed. Quarantine
  the row with reason lone_cr. Two consecutive delimiters produce an
  empty row between them. A final delimiter adds no row. Keep a final
  unterminated row. Text is exact UTF-8 after the declared transform.
  Quarantine malformed text. Raw spans include delimiters.
* A present header declares the ordered cells as raw bytes between
  semicolons, quotes included. Compare each cell byte for byte. There is
  no quoting grammar. The Wine header quotes every name. A missing header
  or any difference, including omitted quotes, refuses the source by name.
  Consume the header before counting rows. The source content digest
  covers its bytes. The first data row has ordinal zero.
* Split Wine CSV on semicolons. A double quote in a data cell quarantines
  the row. Convert each decimal to f64, rounding to nearest with ties to
  even. An empty, malformed or non-finite field quarantines the row.
  Check the resulting numeric record against the declared dtype and shape.
* Raw Numeric uses fixed-width little-endian row-major words of the declared
  dtype and shape. A normalized numeric record is a tuple of ASCII
  numeric/1, ASCII dtype, a counted list of u64 dimensions and one byte
  string of little-endian row-major values. Preserve signed zero.
* Structured names the ordered schema blob. Read consecutive self-delimiting
  tuples of ASCII fields/1, schema ID and a counted list of optional byte
  strings in field order. Absent and present-empty are distinct. Check each
  tuple. Comparing across schemas requires a declared common projection.

## Order, validation and publication

SuppliedOrder lists every framed occurrence exactly once. Use zero-based
ordinals within each revision and split. Refuse duplicate sources,
duplicate occurrences, gaps, unknown sources or splits and unframed rows.
Rejected and quarantined rows retain their positions. Skip them on read
and record each skip. The header is outside this list and all counts.

ValidationReport names the ordered schema. Its counts, reasons and
input_complete must match the manifest. Use only the following pairs.

| Disposition | Reason texts |
| --- | --- |
| Rejected | schema_reference, field_count, dtype, shape |
| Quarantined | invalid_utf8, lone_cr, field_count, invalid_layout, invalid_decimal, non_finite |

Reject only decoded records that fail the schema. Quarantine a malformed
row or failed transform, including a CSV field count error. Never accept
external rejections. Count each framed row once. Accepted, rejected and
quarantined must sum to framed. Reason counts must sum by disposition.
An unframeable tail, including a partial numeric row or structured tuple,
sets input_complete to false. Mark the manifest Incomplete and refuse
publication. Require positive framed and eligible accepted counts. Default
tolerance is 0/1. Require denominator > 0 and numerator ≤ denominator.
Compare quarantined × denominator ≤ numerator × framed in u128.

QuarantineShard is the table and Rust name of the **Quarantine@1** record.
It contains the restricted rows with half-open raw byte spans. The existing
unversioned Quarantine tuple holds only shard, the blob ID of those record
bytes. Never add a second hash. Access to the restricted shard requires
separate authorization.

DedupParams names the normalization and ordered schema. DuplicateKeys
lists one BLAKE3-256 digest of normalized bytes per accepted occurrence
in order, including repeats. Compare bytes on a hit. Keep raw spans,
occurrences, shard locations, grants, receipts and out-of-schema metadata
out of the key. Changing metadata outside the schema changes neither key
nor manifest ID. Changing a field inside changes both. DedupStats counts
accepted rows, unique records and repeats. Never drop a repeat.
