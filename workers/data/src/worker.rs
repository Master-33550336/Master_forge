//! Resolve only the blobs named by this assignment. The restricted raw
//! rows leave the worker as a separate object, never in the report.
use crate::{
    counts::{Counts, Row},
    records::{Decoder, Error, FieldSchema, Number, NumericSchema, count, field, scan_with_budget},
};
use mf_types::{ObjectId, ObjectType, records::*};
use mf_worker::{Answer, BudgetRead, Call, Worker};
use std::io;
mod candidate;

type ReadInput<'a> = dyn Fn(&str, ObjectId) -> io::Result<Vec<u8>> + 'a;

fn charge(free: &mut usize, bytes: usize) -> Result<(), String> {
    *free = free
        .checked_sub(bytes)
        .ok_or_else(|| Error::Limit.to_string())?;
    Ok(())
}

fn strings(values: &Vec<String>) -> usize {
    values.capacity() * size_of::<String>() + values.iter().map(String::capacity).sum::<usize>()
}

fn layout_bytes(value: &NumericLayout) -> usize {
    size_of::<NumericLayout>() + value.dtype.capacity() + value.shape.capacity() * size_of::<u64>()
}

fn spec_bytes(spec: &ManifestSpec) -> usize {
    spec.sources.0.capacity() * size_of::<DataSource>()
        + spec
            .sources
            .0
            .iter()
            .map(|s| s.split.capacity() + strings(&s.purposes.0))
            .sum::<usize>()
        + spec.transforms.capacity() * size_of::<Transform>()
        + spec
            .transforms
            .iter()
            .map(|t| t.version.capacity())
            .sum::<usize>()
}

// Walk borrowed lengths only. The contract decoder still validates the
// entire record, including the version and occurrence identities.
fn order_budget(
    mut bytes: &[u8],
    encoded: usize,
    sources: usize,
    mut free: usize,
) -> Result<(), Error> {
    count(&mut bytes)?;
    field(&mut bytes)?; // version
    let mut rows = field(&mut bytes)?;
    let n = count(&mut rows)?;
    // The shared list decoder pushes one occurrence at a time. Account
    // for the spare slots at each doubling, including the first four.
    let slots = if n == 0 {
        0
    } else {
        n.max(4).checked_next_power_of_two().ok_or(Error::Limit)?
    };
    let storage = |count: usize, size: usize| count.checked_mul(size).ok_or(Error::Limit);
    let slots = storage(slots, size_of::<Occurrence>())?;
    free = free.checked_sub(slots).ok_or(Error::Limit)?;
    // Uniqueness runs in both phases. The encoded input is dropped before
    // coverage creates its sorted source counts. The two never overlap.
    let keys = storage(n, size_of::<(&[u8; 32], &String, u64)>())?;
    let counts = storage(sources, size_of::<((&[u8; 32], &String), (u64, u64))>())?;
    free = free
        .checked_sub(keys)
        .and_then(|v| v.checked_sub(encoded.max(counts)))
        .ok_or(Error::Limit)?;
    for _ in 0..n {
        let mut occurrence = field(&mut rows)?;
        count(&mut occurrence)?;
        field(&mut occurrence)?; // revision
        free = free
            .checked_sub(field(&mut occurrence)?.len())
            .ok_or(Error::Limit)?;
    }
    Ok(())
}

pub struct DataWorker {
    materialise: bool,
    spec: Option<ManifestSpec>,
    launcher_limit: usize,
    limit: usize,
    depth: usize,
}

impl DataWorker {
    /// The launcher supplies the job's byte and nesting limits.
    pub fn new(limit: usize, depth: usize) -> Self {
        Self {
            materialise: false,
            spec: None,
            launcher_limit: limit,
            limit,
            depth,
        }
    }

    /// The materialisation job includes the candidate and all stored
    /// evidence. A validation-only job still emits just the two reports.
    pub fn materialiser(limit: usize, depth: usize) -> Self {
        Self {
            materialise: true,
            ..Self::new(limit, depth)
        }
    }

    fn validate(&self, spec: &ManifestSpec, read: &BudgetRead<'_>) -> Result<Answer, String> {
        let mut remaining = self.limit;
        charge(&mut remaining, spec_bytes(spec))?;
        let input = |name: &str, id, free: usize| {
            let bytes = read(name, ObjectId::from_bytes(id), Some(free)).map_err(|e| {
                if e.kind() == io::ErrorKind::FileTooLarge {
                    return format!(
                        "Input {name} exceeds the remaining memory limit. Check the assignment."
                    );
                }
                format!("Missing or changed {name}. Check the assigned input and quota.")
            })?;
            if bytes.capacity() > free {
                return Err(Error::Limit.to_string());
            }
            Ok(bytes)
        };
        // The reader's bytes and the decoder's owned fields coexist until
        // decoding finishes. Only the latter survive the call.
        let framing = {
            let bytes = input("framing", spec.framing, remaining)?;
            let value = Framing::decode(&bytes, remaining - bytes.capacity(), self.depth).map_err(
                |_| "Invalid framing or memory limit. Check the declared record format.",
            )?;
            let size = match &value.kind {
                FrameKind::TextLines(Some(header)) => strings(&header.0),
                FrameKind::Numeric(layout) => layout_bytes(layout),
                _ => 0,
            };
            charge(&mut remaining, size)?;
            if bytes.capacity() > remaining {
                return Err(Error::Limit.to_string());
            }
            value
        };
        let schema_bytes = input("ordered_schema", spec.ordered_schema, remaining)?;
        let schema = OrderedSchema::decode(
            &schema_bytes,
            remaining - schema_bytes.capacity(),
            self.depth,
        )
        .map_err(|_| "Invalid ordered schema or memory limit. Check the type and field list.")?;
        spec.shard_plan
            .check_schema(&schema.kind)
            .map_err(|reason| reason.to_string())?;
        let size = match &schema.kind {
            SchemaKind::Fields(names) => strings(&names.0),
            SchemaKind::Numeric(layout) => layout_bytes(layout),
            SchemaKind::Text => 0,
        };
        charge(&mut remaining, size)?;
        if schema_bytes.capacity() > remaining {
            return Err(Error::Limit.to_string());
        }
        let field_schema = if let SchemaKind::Fields(columns) = &schema.kind {
            Some(FieldSchema::new(&schema_bytes, columns.0.len()))
        } else {
            None
        };
        drop(schema_bytes);
        {
            let bytes = input("normalization", spec.normalization, remaining)?;
            Normalization::decode(&bytes, remaining - bytes.capacity(), self.depth)
                .map_err(|_| "Invalid normalization or memory limit. Use identity.")?;
        }
        // Other versioned steps describe preparation already performed.
        let mut steps = spec
            .transforms
            .iter()
            .filter(|t| t.version == Transform::CSV_NUMERIC);
        let decoding = steps.next().map_or(&[][..], std::slice::from_ref);
        if steps.next().is_some() {
            return Err(RecipeError::WrongPairing.to_string());
        }
        framing
            .kind
            .check_pairing(decoding, &schema.kind)
            .map_err(|e| e.to_string())?;
        let names;
        let decoder = match (&framing.kind, &schema.kind) {
            (FrameKind::TextLines(None), SchemaKind::Text) => Decoder::Utf8,
            (FrameKind::TextLines(Some(header)), SchemaKind::Numeric(layout)) => {
                charge(&mut remaining, header.0.len() * size_of::<&str>())?;
                names = header.0.iter().map(String::as_str).collect::<Vec<_>>();
                Decoder::Wine {
                    names: &names,
                    expected: numeric(layout)?,
                }
            }
            (FrameKind::Numeric(_), SchemaKind::Numeric(layout)) => {
                let expected = numeric(layout)?;
                Decoder::Numeric {
                    dtype: expected.dtype,
                    shape: expected.shape,
                    finite_only: false,
                    expected,
                }
            }
            (FrameKind::Structured(reference), SchemaKind::Fields(_)) => {
                if reference != &spec.ordered_schema {
                    return Err(Error::Schema.to_string());
                }
                Decoder::Structured(
                    field_schema
                        .as_ref()
                        .ok_or_else(|| Error::Schema.to_string())?,
                )
            }
            _ => return Err(RecipeError::WrongPairing.to_string()),
        };
        let mut accepted = candidate::Rows::default();
        let mut totals = Counts::default();
        let mut quarantine = QuarantineShard { rows: vec![] };
        let mut complete = true;
        charge(
            &mut remaining,
            spec.sources.0.len() * size_of::<(&DataSource, u64)>(),
        )?;
        let mut inventory = Vec::with_capacity(spec.sources.0.len());
        for (index, source) in spec.sources.0.iter().enumerate() {
            let data = input(&format!("source.{index}"), source.content, remaining)?;
            charge(&mut remaining, data.capacity())?;
            let result = scan_with_budget(data.as_slice(), decoder, &mut remaining, |row, free| {
                totals.record(row.disposition).map_err(|_| Error::Limit)?;
                if self.materialise && matches!(row.disposition, Row::Accepted) {
                    accepted.keep(source, &row, free)?;
                }
                if let Row::Quarantined(reason) = row.disposition {
                    // The slot contains the occurrence and fixed fields. Charge
                    // owned payloads separately before copying any of them.
                    for bytes in [source.split.len(), row.raw.len(), reason.len()] {
                        *free = free.checked_sub(bytes).ok_or(Error::Limit)?;
                    }
                    let rows = &mut quarantine.rows;
                    if rows.len() == rows.capacity() {
                        let slots = *free / size_of::<QuarantineRow>();
                        let growth = rows.capacity().max(1).min(slots);
                        if growth == 0 {
                            return Err(Error::Limit);
                        }
                        let before = rows.capacity();
                        rows.try_reserve_exact(growth).map_err(|_| Error::Limit)?;
                        let reserved = (rows.capacity() - before) * size_of::<QuarantineRow>();
                        *free = free.checked_sub(reserved).ok_or(Error::Limit)?;
                    }
                    rows.push(QuarantineRow {
                        occurrence: Occurrence {
                            revision: source.revision,
                            split: source.split.clone(),
                            ordinal: row.ordinal,
                        },
                        raw_start: row.span.start,
                        raw_end: row.span.end,
                        raw: row.raw.into(),
                        reason: reason.into(),
                        disposition: Disposition::Quarantined,
                    });
                }
                Ok(())
            })
            .map_err(|e| e.to_string())?;
            remaining += data.capacity();
            drop(data);
            complete &= result.completeness == Completeness::Complete;
            inventory.push((source, result.totals.framed));
        }
        {
            let bytes = input("supplied_order", spec.supplied_order, remaining)?;
            order_budget(&bytes, bytes.capacity(), inventory.len(), remaining).map_err(
                |_| "Invalid supplied order or memory limit. Check the order and quota.",
            )?;
            let order = SuppliedOrder::decode(&bytes, remaining - bytes.capacity(), self.depth)
                .map_err(|_| "Invalid supplied order or memory limit. Include each framed occurrence once.")?;
            drop(bytes);
            order
                .check_coverage(inventory.iter().copied())
                .map_err(|e| e.to_string())?;
            if self.materialise {
                accepted.arrange(&order);
            }
        }
        let counts = totals.finish();
        let report = ValidationReport {
            ordered_schema: spec.ordered_schema,
            framed: counts.framed,
            accepted: counts.accepted,
            rejected: counts.rejected,
            quarantined: counts.quarantined,
            reasons: counts.reasons,
            input_complete: complete,
        };
        let mut answer = Answer::default();
        // The contract writer grows its Vec geometrically. Reserve space for
        // doubling and charge the actual capacity retained by the answer.
        let bytes = report
            .encode(remaining / 2, self.depth)
            .map_err(|_| "Invalid validation report or memory limit. Check counts and quota.")?;
        charge(&mut remaining, bytes.capacity())?;
        answer.blobs.push((ValidationReport::NAME.into(), bytes));
        // The handler requests restricted installation by this exact name.
        // Only its object ID belongs in the manifest.
        if !quarantine.rows.is_empty() {
            answer.blobs.push((
                QuarantineShard::NAME.into(),
                quarantine.encode(remaining / 2, self.depth).map_err(
                    |_| "Cannot stage quarantine within the memory limit. Check spans and quota.",
                )?,
            ));
        }
        if self.materialise {
            accepted.finish(
                spec,
                &schema.kind,
                report,
                &mut answer,
                remaining,
                self.depth,
            )?;
        }
        Ok(answer)
    }
}

fn numeric(layout: &NumericLayout) -> Result<NumericSchema<'_>, String> {
    let dtype = match layout.dtype.as_str() {
        "f32" => Number::F32,
        "f64" => Number::F64,
        "u16" => Number::U16,
        "u32" => Number::U32,
        _ => return Err("Unknown numeric dtype. Check the record layout.".into()),
    };
    Ok(NumericSchema {
        dtype,
        shape: &layout.shape,
    })
}

impl Worker for DataWorker {
    const ARTIFACT: ObjectType = ObjectType::BLOB;
    fn bind_memory(&mut self, assigned: Option<u64>) -> Result<Option<u64>, String> {
        let bytes = assigned.ok_or("No memory limit. Supply the job memory allowance.")?;
        self.limit = self
            .launcher_limit
            .min(usize::try_from(bytes).unwrap_or(usize::MAX));
        Ok(Some(self.limit as u64))
    }
    fn load(&mut self, bytes: &[u8]) -> Result<Vec<String>, String> {
        if self.spec.is_some() {
            return Err("AlreadyLoaded".into());
        }
        let available = self
            .limit
            .checked_sub(bytes.len())
            .ok_or("Manifest exceeds the memory limit. Check the assignment.")?;
        let spec = ManifestSpec::decode(bytes, available, self.depth)
            .map_err(|_| "Invalid manifest specification or memory limit. Check the input fields and limits.")?;
        if spec_bytes(&spec) > available {
            return Err("Manifest fields exceed the memory limit. Check the assignment.".into());
        }
        if spec.transforms.iter().any(|t| t.version.is_empty()) {
            return Err("Missing transform version. Record each supplied version.".into());
        }
        for source in &spec.sources.0 {
            if source.licence.is_none() {
                return Err("No source licence. Inspect only until rights are supplied.".into());
            }
            for purpose in &source.purposes.0 {
                Purpose::id_for(purpose).map_err(|e| e.to_string())?;
            }
        }
        self.spec = Some(spec);
        Ok(vec![])
    }
    fn run(&mut self, _: &Call, _: u32) -> Result<Answer, String> {
        Err("No assigned inputs. Run preparation through the worker loop.".into())
    }
    fn run_with_inputs(
        &mut self,
        _: &Call,
        _: u32,
        read: &ReadInput<'_>,
    ) -> Result<Answer, String> {
        let spec = self.spec.as_ref().ok_or("NotLoaded")?;
        self.validate(spec, &|name, id, _| read(name, id))
    }
    fn run_with_budget(
        &mut self,
        _: &Call,
        _: u32,
        read: &BudgetRead<'_>,
    ) -> Result<Answer, String> {
        self.validate(self.spec.as_ref().ok_or("NotLoaded")?, read)
    }
    fn unload(&mut self) {
        self.spec = None;
    }
}

#[test]
fn order_budget_covers_decoder_capacity_and_each_check_phase() {
    for n in [0, 1, 4, 5, 257, 330] {
        let order = SuppliedOrder {
            occurrences: (0..n)
                .map(|ordinal| Occurrence {
                    revision: [0; 32],
                    split: "train".into(),
                    ordinal,
                })
                .collect(),
        };
        let bytes = order.encode(65536, 32).unwrap();
        let decoded = SuppliedOrder::decode(&bytes, 65536, 32).unwrap();
        let rows = &decoded.occurrences;
        let owned = rows.capacity() * size_of::<Occurrence>()
            + rows.iter().map(|row| row.split.capacity()).sum::<usize>();
        let keys = rows.len() * size_of::<(&[u8; 32], &String, u64)>();
        for sources in [1, 1024] {
            let counts = sources * size_of::<((&[u8; 32], &String), (u64, u64))>();
            let bound = owned + keys + bytes.capacity().max(counts);
            assert_eq!(
                order_budget(&bytes, bytes.capacity(), sources, bound),
                Ok(())
            );
            assert_eq!(
                order_budget(&bytes, bytes.capacity(), sources, bound - 1),
                Err(Error::Limit)
            );
        }
    }
}
