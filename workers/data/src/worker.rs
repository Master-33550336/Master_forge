//! Resolve only the blobs named by this assignment. The restricted raw
//! rows leave the worker as a separate object, never in the report.
use crate::{
    counts::{Counts, Row},
    records::{Decoder, Error, FieldSchema, Number, NumericSchema, scan},
};
use mf_types::{ObjectId, ObjectType, records::*};
use mf_worker::{Answer, Call, Worker};
use std::io;

type ReadInput<'a> = dyn Fn(&str, ObjectId) -> io::Result<Vec<u8>> + 'a;

pub struct DataWorker {
    spec: Option<ManifestSpec>,
    launcher_limit: usize,
    limit: usize,
    depth: usize,
}

impl DataWorker {
    /// The launcher supplies the job's byte and nesting limits.
    pub fn new(limit: usize, depth: usize) -> Self {
        Self {
            spec: None,
            launcher_limit: limit,
            limit,
            depth,
        }
    }

    fn validate(&self, spec: &ManifestSpec, read: &ReadInput<'_>) -> Result<Answer, String> {
        let input = |name: &str, id| {
            read(name, ObjectId::from_bytes(id)).map_err(|_| {
                format!("Missing or changed {name}. Check the assigned input and quota.")
            })
        };
        let framing = Framing::decode(&input("framing", spec.framing)?, self.limit, self.depth)
            .map_err(|_| "Invalid framing. Check the declared record format.")?;
        let schema_bytes = input("ordered_schema", spec.ordered_schema)?;
        let schema = OrderedSchema::decode(&schema_bytes, self.limit, self.depth)
            .map_err(|_| "Invalid ordered schema. Check the type and non-empty field list.")?;
        Normalization::decode(
            &input("normalization", spec.normalization)?,
            self.limit,
            self.depth,
        )
        .map_err(|_| "Invalid normalization. Use identity.")?;
        let order = SuppliedOrder::decode(
            &input("supplied_order", spec.supplied_order)?,
            self.limit,
            self.depth,
        )
        .map_err(|_| "Invalid supplied order. Include each framed occurrence once.")?;

        // Other versioned steps describe preparation already performed.
        let decoding: Vec<_> = spec
            .transforms
            .iter()
            .filter(|t| t.version == Transform::CSV_NUMERIC)
            .cloned()
            .collect();
        framing
            .kind
            .check_pairing(&decoding, &schema.kind)
            .map_err(|e| e.to_string())?;
        let names;
        let fields;
        let decoder = match (&framing.kind, &schema.kind) {
            (FrameKind::TextLines(None), SchemaKind::Text) => Decoder::Utf8,
            (FrameKind::TextLines(Some(header)), SchemaKind::Numeric(layout)) => {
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
            (FrameKind::Structured(reference), SchemaKind::Fields(columns)) => {
                if reference != &spec.ordered_schema {
                    return Err(Error::Schema.to_string());
                }
                fields = FieldSchema::new(&schema_bytes, columns.0.len());
                Decoder::Structured(&fields)
            }
            _ => return Err(RecipeError::WrongPairing.to_string()),
        };
        let mut totals = Counts::default();
        let mut quarantine = QuarantineShard { rows: vec![] };
        let mut remaining = self.limit;
        let mut complete = true;
        let mut inventory = Vec::new();
        for (index, source) in spec.sources.0.iter().enumerate() {
            let data = input(&format!("source.{index}"), source.content)?;
            let result = scan(data.as_slice(), decoder, self.limit, |row| {
                totals.record(row.disposition).map_err(|_| Error::Limit)?;
                if let Row::Quarantined(reason) = row.disposition {
                    // The slot contains the occurrence and fixed fields. Charge
                    // owned payloads separately before copying any of them.
                    for bytes in [source.split.len(), row.raw.len(), reason.len()] {
                        remaining = remaining.checked_sub(bytes).ok_or(Error::Limit)?;
                    }
                    let rows = &mut quarantine.rows;
                    if rows.len() == rows.capacity() {
                        let slots = remaining / size_of::<QuarantineRow>();
                        let growth = rows.capacity().max(1).min(slots);
                        if growth == 0 {
                            return Err(Error::Limit);
                        }
                        let before = rows.capacity();
                        rows.try_reserve_exact(growth).map_err(|_| Error::Limit)?;
                        let reserved = (rows.capacity() - before) * size_of::<QuarantineRow>();
                        remaining = remaining.checked_sub(reserved).ok_or(Error::Limit)?;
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
            complete &= result.completeness == Completeness::Complete;
            inventory.push((source, result.totals.framed));
        }
        order.check_coverage(inventory).map_err(|e| e.to_string())?;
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
        answer.blobs.push((
            ValidationReport::NAME.into(),
            report
                .encode(self.limit, self.depth)
                .map_err(|_| "Invalid validation report. Check counts and quota.")?,
        ));
        // JOIN: mark the quarantine object restricted at supervisor staging.
        // Only its object ID belongs in the manifest.
        if !quarantine.rows.is_empty() {
            answer.blobs.push((
                QuarantineShard::NAME.into(),
                quarantine
                    .encode(self.limit, self.depth)
                    .map_err(|_| "Cannot stage quarantine. Check row spans and quota.")?,
            ));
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
        let spec = ManifestSpec::decode(bytes, self.limit, self.depth)
            .map_err(|_| "Invalid manifest specification. Check the input fields and limits.")?;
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
        self.validate(spec, read)
    }
    fn unload(&mut self) {
        self.spec = None;
    }
}
