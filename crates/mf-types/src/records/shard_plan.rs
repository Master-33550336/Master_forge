//! Check the plan against spans before using the stored shard bytes.
use super::*;
use crate::ObjectType;
use std::collections::BTreeSet;

/// An independently measured row in supplied order. Count payload bytes
/// for Parquet and tokens for U16 or U32. Raw offsets are always bytes.
#[derive(Clone, Copy, Debug)]
pub struct AcceptedRow<'a> {
    pub occurrence: &'a Occurrence,
    pub raw_start: u64,
    pub raw_end: u64,
    pub elements: u64,
}

impl ParquetProfile {
    /// All fields are fixed literals. Use the same encoder as for the stored record.
    pub fn id_v1() -> Result<[u8; 32], Reason> {
        let profile = Self {
            crate_version: ParquetCrate,
            writer: ParquetWriter,
            format: ParquetFormat,
            root: ParquetRoot,
            column: ParquetColumn,
            created_by: ParquetCreator,
            row_group_rows: ParquetGroupRows,
            calls_per_group: ParquetCalls,
            encoding: ParquetEncoding,
            dictionary: False,
            compression: ParquetCompression,
            statistics: ParquetStatistics,
            column_index: False,
            offset_index: False,
            bloom_filter: False,
            key_value_metadata: False,
            data_page_size_limit: ParquetPageBytes,
            data_page_row_count_limit: ParquetGroupRows,
            write_batch_size: ParquetBatchRows,
        };
        let bytes = profile.encode(usize::MAX, 1)?;
        Ok(*ObjectType::BLOB.id_of(&bytes).as_bytes())
    }
}

impl ShardPlan {
    pub fn check(&self) -> Result<(), Reason> {
        if self.max_elements == 0 {
            return Err(Reason::ZeroShardLimit);
        }
        match (&self.representation, self.parquet_profile) {
            (Representation::Parquet, None) => Err(Reason::MissingParquetProfile),
            (Representation::Parquet, Some(id)) if id != ParquetProfile::id_v1()? => {
                Err(Reason::WrongParquetProfile)
            }
            (Representation::U16 | Representation::U32, Some(_)) => {
                Err(Reason::UnexpectedParquetProfile)
            }
            _ => Ok(()),
        }
    }

    /// Use the decoded kind from the resolved ordered schema.
    pub fn check_schema(&self, schema: &SchemaKind) -> Result<(), Reason> {
        self.check()?;
        let dtype = match self.representation {
            Representation::Parquet => return Ok(()),
            Representation::U16 => "u16",
            Representation::U32 => "u32",
        };
        match schema {
            SchemaKind::Numeric(layout) if layout.dtype == dtype => Ok(()),
            SchemaKind::Numeric(_) => Err(Reason::TokenDtypeMismatch),
            _ => Err(Reason::RecordNeedsParquet),
        }
    }
}

impl DataManifest {
    /// Rebuild cuts from span lengths. Check the reported sizes only afterwards.
    pub(super) fn check_cuts(&self) -> Result<(), Reason> {
        self.shard_plan.check()?;
        let limit = self.shard_plan.max_elements;
        let mut seen = BTreeSet::new();
        let mut previous: Option<&RecordSpan> = None;
        let mut record_end = 0;
        for (index, shard) in self.shards.iter().enumerate() {
            if shard.representation != self.shard_plan.representation {
                return Err(Reason::ShardRepresentationMismatch);
            }
            if shard.spans.is_empty() {
                return Err(Reason::ShardWithoutSpans);
            }
            let mut used = 0u64;
            for span in &shard.spans {
                if used == limit {
                    return Err(Reason::WrongShardCut);
                }
                if span.shard_offset != used {
                    return Err(Reason::ShardOffsetMismatch);
                }
                if span.raw_end < span.raw_start {
                    return Err(Reason::WrongRawRange);
                }
                let row = &span.occurrence;
                if let Some(prior) = previous.filter(|p| p.occurrence == *row) {
                    if span.length == 0 || prior.length == 0 {
                        return Err(Reason::EmptyRowSplit);
                    }
                    if used != 0 {
                        return Err(Reason::WrongShardCut);
                    }
                    if (prior.raw_start, prior.raw_end) != (span.raw_start, span.raw_end) {
                        return Err(Reason::WrongRawRange);
                    }
                } else {
                    if !seen.insert((&row.revision, &row.split, row.ordinal)) {
                        return Err(Reason::RepeatedRow);
                    }
                    record_end = 0;
                }
                if span.record_offset != record_end {
                    return Err(Reason::RecordOffsetMismatch);
                }
                used = used
                    .checked_add(span.length)
                    .ok_or(Reason::ShardOffsetMismatch)?;
                if used > limit {
                    return Err(Reason::WrongShardCut);
                }
                record_end = record_end
                    .checked_add(span.length)
                    .ok_or(Reason::RecordOffsetMismatch)?;
                previous = Some(span);
            }
            if used != shard.elements {
                return Err(Reason::ShardSizeMismatch);
            }
            if index + 1 < self.shards.len() && used != limit {
                return Err(Reason::WrongShardCut);
            }
        }
        if seen.len() as u64 != self.validation.accepted {
            return Err(Reason::AcceptedCountMismatch);
        }
        Ok(())
    }

    /// Supply the verified decoded schema and accepted rows in supplied order,
    /// independently of these shards. The caller still checks blob contents,
    /// the other recipe fields, permissions and publication limits.
    pub fn check_shards<'a>(
        &self,
        spec: &ManifestSpec,
        schema: &SchemaKind,
        accepted: impl IntoIterator<Item = AcceptedRow<'a>>,
    ) -> Result<(), Reason> {
        // All plan fields have a single exact encoding.
        if self.shard_plan != spec.shard_plan {
            return Err(Reason::ShardPlanMismatch);
        }
        spec.shard_plan.check_schema(schema)?;
        self.check_cuts()?;
        let tokens = match (&spec.shard_plan.representation, schema) {
            (Representation::U16 | Representation::U32, SchemaKind::Numeric(layout)) => {
                Some(if layout.shape.contains(&0) {
                    0
                } else {
                    layout
                        .shape
                        .iter()
                        .copied()
                        .try_fold(1u64, u64::checked_mul)
                        .ok_or(Reason::TokenCountMismatch)?
                })
            }
            _ => None,
        };
        let mut rows = accepted.into_iter();
        let mut spans = self.shards.iter().flat_map(|s| &s.spans).peekable();
        while let Some(span) = spans.next() {
            if spans
                .peek()
                .is_some_and(|next| next.occurrence == span.occurrence)
            {
                continue;
            }
            let row = rows.next().ok_or(Reason::WrongRowOrder)?;
            if row.occurrence != &span.occurrence {
                return Err(Reason::WrongRowOrder);
            }
            if (span.raw_start, span.raw_end) != (row.raw_start, row.raw_end) {
                return Err(Reason::WrongRawRange);
            }
            if tokens.is_some_and(|n| row.elements != n) {
                return Err(Reason::TokenCountMismatch);
            }
            // check_cuts checked the sum and all earlier parts of this row.
            if span.record_offset + span.length != row.elements {
                return Err(Reason::RowLengthMismatch);
            }
        }
        if rows.next().is_some() {
            return Err(Reason::WrongRowOrder);
        }
        Ok(())
    }
}
