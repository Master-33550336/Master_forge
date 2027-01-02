//! Retain accepted normalized bytes only for materialisation. The same
//! scan supplies dispositions, original spans and the validation report.
use super::*;
use crate::{
    records::{Prepared, exact_duplicates},
    shards::{Accepted, ShardError, write_with_budget},
};
use std::ops::Range;

struct Kept<'a> {
    source: &'a DataSource,
    ordinal: u64,
    raw: Range<u64>,
    normalized: Box<[u8]>,
    position: usize,
}

#[derive(Default)]
pub(super) struct Rows<'a>(Vec<Kept<'a>>);

fn slot<T>(v: &mut Vec<T>, free: &mut usize) -> Result<(), Error> {
    if v.len() == v.capacity() {
        let n = v.len().max(1).min(*free / size_of::<T>());
        if n == 0 {
            return Err(Error::Limit);
        }
        v.try_reserve_exact(n).map_err(|_| Error::Limit)?;
        *free = free
            .checked_sub((v.capacity() - v.len()) * size_of::<T>())
            .ok_or(Error::Limit)?;
    }
    Ok(())
}

fn room<T>(n: usize, free: &mut usize) -> Result<Vec<T>, String> {
    charge(
        free,
        n.checked_mul(size_of::<T>())
            .ok_or_else(|| Error::Limit.to_string())?,
    )?;
    let mut v = Vec::new();
    v.try_reserve_exact(n)
        .map_err(|_| Error::Limit.to_string())?;
    Ok(v)
}

impl<'a> Rows<'a> {
    pub(super) fn keep(
        &mut self,
        source: &'a DataSource,
        row: &Prepared<'_>,
        free: &mut usize,
    ) -> Result<(), Error> {
        let bytes = row.normalized?;
        *free = free.checked_sub(bytes.len()).ok_or(Error::Limit)?;
        slot(&mut self.0, free)?;
        self.0.push(Kept {
            source,
            ordinal: row.ordinal,
            raw: row.span.clone(),
            normalized: bytes.into(),
            position: 0,
        });
        Ok(())
    }

    // Coverage has checked every occurrence exactly once. Rejected and
    // quarantined rows retain their places but supply no shard payload.
    pub(super) fn arrange(&mut self, order: &SuppliedOrder) {
        self.0.sort_unstable_by(|a, b| a.key().cmp(&b.key()));
        for (position, o) in order.occurrences.iter().enumerate() {
            let k = (&o.revision, o.split.as_str(), o.ordinal);
            if let Ok(i) = self.0.binary_search_by(|row| row.key().cmp(&k)) {
                self.0[i].position = position;
            }
        }
        self.0.sort_unstable_by_key(|row| row.position);
    }

    pub(super) fn finish(
        self,
        spec: &ManifestSpec,
        schema: &SchemaKind,
        report: ValidationReport,
        answer: &mut Answer,
        mut free: usize,
        depth: usize,
    ) -> Result<(), String> {
        let mut quarantine = None;
        for (name, bytes) in &answer.blobs {
            if name == QuarantineShard::NAME {
                charge(&mut free, bytes.capacity())?;
                quarantine = Some(Quarantine {
                    shard: *ObjectType::BLOB.id_of(bytes).as_bytes(),
                });
            }
            charge(&mut free, name.capacity())?;
        }
        charge(
            &mut free,
            answer.blobs.capacity() * size_of::<(String, Vec<u8>)>(),
        )?;
        let validation = Validation {
            framed: report.framed,
            accepted: report.accepted,
            rejected: report.rejected,
            quarantined: report.quarantined,
            reasons: report.reasons,
            quarantine,
            completeness: if report.input_complete {
                Completeness::Complete
            } else {
                Completeness::Incomplete
            },
            tolerance: spec.tolerance.clone(),
            report: *ObjectType::BLOB.id_of(&answer.blobs[0].1).as_bytes(),
        };
        let mut out = Outputs {
            answer,
            free,
            depth,
        };
        let dedup = self.duplicates(spec, &mut out)?;
        let shards = self.files(spec, schema, &mut out)?;
        charge(&mut out.free, spec_bytes(spec))?;
        let mut licences = room(spec.sources.0.len(), &mut out.free)?;
        licences.extend(spec.sources.0.iter().filter_map(|s| s.licence));
        licences.sort_unstable();
        licences.dedup();
        let manifest = DataManifest {
            sources: spec.sources.clone(),
            transforms: spec.transforms.clone(),
            shards,
            licence_set: Set(licences),
            dedup,
            validation,
            bytes_per_unit: None,
            scored_bytes: None,
            framing: spec.framing,
            ordered_schema: spec.ordered_schema,
            normalization: spec.normalization,
            supplied_order: spec.supplied_order,
            shard_plan: spec.shard_plan.clone(),
        };
        out.record(manifest.into())?;
        Ok(())
    }

    fn duplicates(&self, spec: &ManifestSpec, out: &mut Outputs<'_>) -> Result<Dedup, String> {
        let mut scratch = out.free;
        let mut rows = room(self.0.len(), &mut scratch)?;
        rows.extend(self.0.iter().map(|r| r.normalized.as_ref()));
        let evidence = exact_duplicates(
            DedupParams {
                normalization: spec.normalization,
                ordered_schema: spec.ordered_schema,
            },
            &rows,
            scratch,
        )
        .map_err(|e| e.to_string())?;
        drop(rows);
        charge(
            &mut out.free,
            evidence.keys.keys.capacity() * size_of::<[u8; 32]>(),
        )?;
        Ok(Dedup {
            parameters: out.record(evidence.parameters.into())?,
            normalized_keys: out.record(evidence.keys.into())?,
            statistics: out.record(evidence.statistics.into())?,
        })
    }

    fn files(
        &self,
        spec: &ManifestSpec,
        schema: &SchemaKind,
        out: &mut Outputs<'_>,
    ) -> Result<Vec<Shard>, String> {
        let mut rows = room(self.0.len(), &mut out.free)?;
        for r in &self.0 {
            charge(&mut out.free, r.source.split.len())?;
            let mut payload = r.normalized.as_ref();
            if spec.shard_plan.representation != Representation::Parquet {
                // Numeric/1 stores the little-endian words in its last field.
                let _ = count(&mut payload).map_err(|e| e.to_string())?;
                for _ in 0..3 {
                    field(&mut payload).map_err(|e| e.to_string())?;
                }
                payload = field(&mut payload).map_err(|e| e.to_string())?;
            }
            rows.push(Accepted {
                occurrence: Occurrence {
                    revision: r.source.revision,
                    split: r.source.split.clone(),
                    ordinal: r.ordinal,
                },
                raw: r.raw.clone(),
                payload,
            });
        }
        // Keep the writer buffers apart from retained files for the
        // entire collection, then release them before encoding the manifest.
        let buffers =
            if spec.shard_plan.representation == Representation::Parquet && !rows.is_empty() {
                crate::shards::WRITER_BUFFERS
            } else {
                0
            };
        charge(&mut out.free, buffers)?;
        let mut shards = Vec::new();
        write_with_budget(&spec.shard_plan, schema, &rows, out.free, |shard, bytes| {
            slot(&mut shards, &mut out.free).map_err(|_| ShardError::Limit)?;
            let spans = shard.spans.capacity() * size_of::<RecordSpan>()
                + shard
                    .spans
                    .iter()
                    .map(|s| s.occurrence.split.capacity())
                    .sum::<usize>();
            out.free = out.free.checked_sub(spans).ok_or(ShardError::Limit)?;
            let name = ObjectId::from_bytes(shard.content).to_hex();
            if !out.answer.blobs.iter().any(|(n, _)| n == &name) {
                out.add(name, bytes)?;
            }
            shards.push(shard);
            Ok(out.free)
        })
        .map_err(|e| e.to_string())?;
        out.free += buffers;
        Ok(shards)
    }
}
impl Kept<'_> {
    fn key(&self) -> (&[u8; 32], &str, u64) {
        (&self.source.revision, &self.source.split, self.ordinal)
    }
}

struct Outputs<'a> {
    answer: &'a mut Answer,
    free: usize,
    depth: usize,
}
impl Outputs<'_> {
    fn record(&mut self, record: Record) -> Result<[u8; 32], String> {
        let bytes = record
            .encode(self.free / 2, self.depth)
            .map_err(|e| e.to_string())?;
        let id = *ObjectType::BLOB.id_of(&bytes).as_bytes();
        self.add(record.name().into(), bytes)
            .map_err(|e| e.to_string())?;
        Ok(id)
    }
    fn add(&mut self, name: String, bytes: Vec<u8>) -> Result<(), ShardError> {
        if self.answer.blobs.len() >= mf_wire::MAX_OBJECTS {
            return Err(ShardError::Limit);
        }
        self.free = self
            .free
            .checked_sub(bytes.capacity() + name.capacity())
            .ok_or(ShardError::Limit)?;
        slot(&mut self.answer.blobs, &mut self.free).map_err(|_| ShardError::Limit)?;
        self.answer.blobs.push((name, bytes));
        Ok(())
    }
}
