# Shard plan and manifest checks

ShardPlan@1 is the last field of both ManifestSpec@1 and DataManifest@1.
Use the record bytes, including the version. At admission compare the two
plans byte for byte. Refuse ShardPlanMismatch if they differ, even when
both plans give the same cuts for these rows.

## Reading a plan

* Refuse ZeroShardLimit when max_elements is zero.
* Parquet requires parquet_profile. Refuse MissingParquetProfile if absent.
  Refuse WrongParquetProfile unless it is the blob ID of the exact
  ParquetProfile@1 bytes defined in shards.toml.
* U16 and U32 require an absent profile. Refuse UnexpectedParquetProfile
  if one is present.

Check the resolved OrderedSchema at admission. For U16 and U32 require
Numeric with dtype exactly `u16` and `u32`, respectively. Refuse
RecordNeedsParquet for other kinds and TokenDtypeMismatch for a different
dtype. Count one token per numeric element. Refuse TokenCountMismatch if
a row's token count differs from the number of elements in its shape.
Use Parquet for record data. Measure Parquet payload in bytes of the
normalized fragments alone. Follow the span units in shards/README.md.

## Checking the cuts

Take accepted rows in supplied order. Start a shard only when a span
arrives. Take as much of the current row as fits. Close the shard as
soon as it reaches max_elements. If a row continues, put the next part
in the next shard. Repeat until the row ends. An empty row contributes
one zero-length span. Leading empty rows stay in shard zero. After a full
shard the next span starts a new shard, even if its length is zero.
A full last shard leaves no extra shard.

On reading or writing a DataManifest, check the cuts again from the plan
and spans. Do not trust the reported element totals.

* Refuse ShardRepresentationMismatch for a shard of another kind and
  ShardWithoutSpans for a shard without a span.
* Refuse WrongShardCut for a short non-final shard, a span past a cut,
  a split away from a cut or a span after a full shard. Refuse
  ShardSizeMismatch when the span lengths do not add up to elements.
* Refuse ShardOffsetMismatch or RecordOffsetMismatch for a gap, overlap
  or overflow in the respective offsets. Start both at zero. Reset only
  the shard offset at a cut within a row. Keep the same occurrence and
  original byte range across the cut. Refuse WrongRawRange for a reversed
  or changed range. Refuse EmptyRowSplit if an empty span shares a row
  with any other span.
* Refuse RepeatedRow if an occurrence returns after another row, and
  AcceptedCountMismatch if the number of rows differs from validation.accepted.

At admission, repeat these checks against the agreed plan. Compare each
row with the accepted rows in supplied order, including occurrence, original
byte range and payload length. Refuse WrongRowOrder for a missing, extra or
misplaced row, WrongRawRange for a different range and RowLengthMismatch
for a different payload length. The caller must also verify the stored
bytes and all references before use.
