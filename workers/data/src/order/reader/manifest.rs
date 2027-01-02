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
            Representation::Parquet => 1,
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
        // Even an empty row has one present value in its shard.
        loop {
            let shard = self
                .manifest
                .shards
                .get(usize::try_from(offset / cap).map_err(|_| Error::Limit)?)
                .ok_or(Error::Invalid("a covering shard"))?;
            let start = offset % cap;
            let take = remaining.min(shard.elements.checked_sub(start).ok_or(Error::Limit)?);
            require(take != 0 || remaining == 0, "contiguous shard spans")?;
            let key = ObjectId::from_bytes(shard.content);
            let len = access.verified_len(key)?;
            if shard.representation == Representation::Parquet {
                let mut scratch = *free;
                let mut file = reserve(&mut scratch, len)?;
                read_into(access, key, 0..len, &mut file, scratch)?;
                require(
                    ObjectType::BLOB.id_of(&file) == key,
                    "the complete Parquet shard",
                )?;
                parquet::copy(file, shard, start..start + take, out, scratch)?;
            } else {
                require(
                    len == word_offset(shard.elements, self.width)?,
                    "the declared token file length",
                )?;
                let range = word_offset(start, self.width)?..word_offset(start + take, self.width)?;
                read_into(access, key, range, out, *free)?;
            }
            remaining -= take;
            if remaining == 0 {
                return Ok(());
            }
            offset += take;
        }
    }
}

fn read_into(
    access: &mut dyn StreamAccess,
    key: ObjectId,
    mut range: Range<usize>,
    out: &mut Vec<u8>,
    free: usize,
) -> Result<()> {
    while !range.is_empty() {
        let n = range.len().min(mf_wire::MAX_PART_BYTES).min(free);
        if n == 0 {
            return Err(Error::Limit);
        }
        let bytes = access.read_verified(key, range.start..range.start + n)?;
        require(
            bytes.len() == n && bytes.capacity() <= free,
            "a complete bounded verified range",
        )?;
        out.extend_from_slice(&bytes);
        range.start += n;
    }
    Ok(())
}
