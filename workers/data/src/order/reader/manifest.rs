use super::*;
use mf_types::records::{AcceptedRow, DataManifest, ManifestSpec, OrderedSchema, Representation};

/// Only spans checked against independently measured accepted rows may be
/// indexed. The caller supplies those rows in the frozen source order.
pub struct ReaderManifest<'a> {
    pub(super) id: ObjectId,
    pub(super) manifest: &'a DataManifest,
    pub(super) rows: &'a [AcceptedRow<'a>],
    pub(super) width: usize,
}
impl<'a> ReaderManifest<'a> {
    pub fn check(
        id: ObjectId,
        manifest: &'a DataManifest,
        spec: &ManifestSpec,
        schema: &OrderedSchema,
        rows: &'a [AcceptedRow<'a>],
        limit: usize,
        depth: usize,
    ) -> Result<Self> {
        let invalid = |_| Error::Invalid("the manifest, schema and span limits");
        require(
            ObjectType::BLOB.id_of(&manifest.encode(limit, depth).map_err(invalid)?) == id
                && ObjectType::BLOB
                    .id_of(&schema.encode(limit, depth).map_err(invalid)?)
                    .as_bytes()
                    == &spec.ordered_schema
                && manifest.ordered_schema == spec.ordered_schema,
            "manifest and schema IDs",
        )?;
        manifest
            .check_shards(spec, &schema.kind, rows.iter().copied())
            .map_err(invalid)?;
        let width = match manifest.shard_plan.representation {
            Representation::U16 => 2,
            Representation::U32 => 4,
            Representation::Parquet => {
                return Err(Error::Invalid("a decoded Parquet payload source"));
            }
        };
        Ok(Self {
            id,
            manifest,
            rows,
            width,
        })
    }
}

pub(super) fn validate_population(
    order: &OrderProgram,
    sources: &[ReaderManifest<'_>],
    pool: &ComponentPopulation,
) -> Result<()> {
    let mut entries = pool.population.iter();
    for source in sources {
        for row in source.rows {
            let mut check = |start| {
                require(
                    entries.next().is_some_and(|p| {
                        p.manifest == *source.id.as_bytes()
                            && p.occurrence == *row.occurrence
                            && p.start == start
                    }),
                    "the supplied population order and starts",
                )
            };
            match &order.unit {
                Unit::Window(w) => {
                    for start in w.starts(row.elements)?.iter() {
                        check(start)?;
                    }
                }
                Unit::WholeRecord | Unit::CarriedSequence(_) => check(0)?,
            }
        }
    }
    require(entries.next().is_none(), "the supplied population length")
}

impl ReaderManifest<'_> {
    // JOIN: whole-backing map with lifetime grant (wave 4 lane 2 step 9).
    // Until then, read only verified ranges from the trusted source.
    pub(super) fn copy(
        &self,
        mut offset: u64,
        mut remaining: u64,
        out: &mut Vec<u8>,
        access: &mut dyn StreamAccess,
        free: &mut usize,
    ) -> Result<()> {
        let cap = self.manifest.shard_plan.max_elements;
        while remaining > 0 {
            let shard = self
                .manifest
                .shards
                .get(usize::try_from(offset / cap).map_err(|_| Error::Limit)?)
                .ok_or(Error::Invalid("a covering shard"))?;
            let start = offset % cap;
            let take = remaining.min(shard.elements.checked_sub(start).ok_or(Error::Limit)?);
            require(take != 0, "contiguous shard spans")?;
            let mut at = word_offset(start, self.width)?;
            let end = word_offset(start + take, self.width)?;
            while at < end {
                let n = (end - at).min(mf_wire::MAX_PART_BYTES).min(*free);
                if n == 0 {
                    return Err(Error::Limit);
                }
                let bytes =
                    access.read_verified(ObjectId::from_bytes(shard.content), at..at + n)?;
                require(
                    bytes.len() == n && bytes.capacity() <= *free,
                    "a complete bounded verified range",
                )?;
                out.extend_from_slice(&bytes);
                at += n;
            }
            remaining -= take;
            offset += take;
        }
        Ok(())
    }
}
