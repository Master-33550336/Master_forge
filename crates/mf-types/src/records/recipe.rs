//! Checks on decoded recipe values. The caller still resolves each blob
//! reference and rechecks effective rights before use.
use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RecipeError {
    UnknownPurposeText,
    UnknownPurposeId,
    PurposeMismatch,
    UnknownNormalization,
    UnknownTransform,
    WrongPairing,
    NumericLayout,
    EmptyFields,
    DuplicateSource,
    DuplicateOccurrence,
    UnknownSplit,
    Unframed,
    Gap,
}

impl std::fmt::Display for RecipeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message())
    }
}

impl RecipeError {
    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::UnknownPurposeText => "Unknown purpose text. Use a registered purpose.",
            Self::UnknownPurposeId => "Unknown purpose ID. Check the purpose registry.",
            Self::PurposeMismatch => "Purpose ID differs from its text. Use the registered pair.",
            Self::UnknownNormalization => "Unknown normalization. Use identity.",
            Self::UnknownTransform => "Unknown decoding transform. Check its version.",
            Self::WrongPairing => {
                "Incompatible recipe. Match framing, header, transform and decoded schema."
            }
            Self::NumericLayout => "Raw numeric layout differs. Match the schema dtype and shape.",
            Self::EmptyFields => "Empty field list. Supply the ordered field names.",
            Self::DuplicateSource => "Repeated source. Supply each revision and split once.",
            Self::DuplicateOccurrence => "Repeated occurrence. Supply each framed row once.",
            Self::UnknownSplit => "Unknown revision or split. Check the source list.",
            Self::Unframed => "Unframed row. Check the zero-based ordinal.",
            Self::Gap => "Incomplete order. Include every framed row.",
        }
    }
}

impl std::error::Error for RecipeError {}

impl Purpose {
    const REGISTRY: [(&'static str, u64); 2] = [("training", 1), ("evaluation", 2)];

    pub fn id_for(text: &str) -> Result<u64, RecipeError> {
        Self::REGISTRY
            .iter()
            .find(|(key, _)| *key == text)
            .map(|(_, id)| *id)
            .ok_or(RecipeError::UnknownPurposeText)
    }

    pub fn text_for(id: u64) -> Result<&'static str, RecipeError> {
        Self::REGISTRY
            .iter()
            .find(|(_, key)| *key == id)
            .map(|(text, _)| *text)
            .ok_or(RecipeError::UnknownPurposeId)
    }

    pub fn check(&self) -> Result<(), RecipeError> {
        let expected = Self::id_for(&self.text)?;
        Self::text_for(self.id)?;
        if self.id != expected {
            return Err(RecipeError::PurposeMismatch);
        }
        Ok(())
    }
}

impl Normalization {
    pub fn check(&self) -> Result<(), RecipeError> {
        match self.transform.as_str() {
            "identity" => Ok(()),
            _ => Err(RecipeError::UnknownNormalization),
        }
    }
}

impl Transform {
    pub const CSV_NUMERIC: &'static str = "csv→numeric/1";
}

impl NumericLayout {
    /// Check a decoded numeric row. A failed transform has no row to check.
    pub fn rejection_reason(&self, dtype: &str, shape: &[u64]) -> Option<&'static str> {
        if self.dtype != dtype {
            Some("dtype")
        } else if self.shape != shape {
            Some("shape")
        } else {
            None
        }
    }
}

impl FrameKind {
    /// Check the registered decoding step on already resolved inputs.
    /// Externally completed preparation steps are provenance only.
    pub fn check_pairing(
        &self,
        decoding: &[Transform],
        schema: &SchemaKind,
    ) -> Result<(), RecipeError> {
        if matches!(schema,SchemaKind::Fields(names) if names.0.is_empty()) {
            return Err(RecipeError::EmptyFields);
        }
        match (self, decoding, schema) {
            (Self::TextLines(None), [], SchemaKind::Text)
            | (Self::Structured(_), [], SchemaKind::Fields(_)) => Ok(()),
            (Self::Numeric(raw), [], SchemaKind::Numeric(declared)) => {
                if declared.rejection_reason(&raw.dtype, &raw.shape).is_some() {
                    return Err(RecipeError::NumericLayout);
                }
                Ok(())
            }
            (Self::TextLines(Some(header)), [step], SchemaKind::Numeric(_))
                if step.version == Transform::CSV_NUMERIC && !header.0.is_empty() =>
            {
                Ok(())
            }
            (_, steps, _) if steps.iter().any(|s| s.version != Transform::CSV_NUMERIC) => {
                Err(RecipeError::UnknownTransform)
            }
            _ => Err(RecipeError::WrongPairing),
        }
    }
}

impl SuppliedOrder {
    pub(super) fn check_unique(&self) -> Result<(), RecipeError> {
        // Sort only borrowed keys. The caller can budget exactly one
        // key per occurrence and the original order stays intact.
        let mut seen: Vec<_> = self
            .occurrences
            .iter()
            .map(|row| (&row.revision, &row.split, row.ordinal))
            .collect();
        seen.sort_unstable();
        if seen.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(RecipeError::DuplicateOccurrence);
        }
        Ok(())
    }

    /// Use independently measured framed counts, including rejected and
    /// quarantined rows. Never allocate from a reported frame count.
    pub fn check_coverage<'a>(
        &self,
        sources: impl IntoIterator<Item = (&'a DataSource, u64)>,
    ) -> Result<(), RecipeError> {
        let mut counts: Vec<_> = sources
            .into_iter()
            .map(|(source, count)| ((&source.revision, &source.split), (count, 0u64)))
            .collect();
        counts.sort_unstable_by_key(|entry| entry.0);
        if counts.windows(2).any(|pair| pair[0].0 == pair[1].0) {
            return Err(RecipeError::DuplicateSource);
        }
        self.check_unique()?;
        for row in &self.occurrences {
            let index = counts
                .binary_search_by_key(&(&row.revision, &row.split), |entry| entry.0)
                .map_err(|_| RecipeError::UnknownSplit)?;
            let (framed, seen) = &mut counts[index].1;
            if row.ordinal >= *framed {
                return Err(RecipeError::Unframed);
            }
            *seen += 1;
        }
        if counts.iter().any(|(_, (framed, seen))| framed != seen) {
            return Err(RecipeError::Gap);
        }
        Ok(())
    }
}

impl Disposition {
    pub fn allows_reason(&self, reason: &str) -> bool {
        match self {
            Self::Rejected => matches!(
                reason,
                "schema_reference" | "field_count" | "dtype" | "shape"
            ),
            Self::Quarantined => matches!(
                reason,
                "invalid_utf8"
                    | "lone_cr"
                    | "field_count"
                    | "invalid_layout"
                    | "invalid_decimal"
                    | "non_finite"
            ),
        }
    }
}

impl QuarantineRow {
    pub(super) fn check_fields(&self) -> Result<(), Reason> {
        if self.disposition != Disposition::Quarantined
            || !self.disposition.allows_reason(&self.reason)
            || self.raw_end.checked_sub(self.raw_start) != Some(self.raw.len() as u64)
        {
            return Err(Reason::Malformed);
        }
        Ok(())
    }
}

impl ValidationReport {
    pub(super) fn check_fields(&self) -> Result<(), Reason> {
        if self
            .reasons
            .0
            .iter()
            .any(|r| !r.disposition.allows_reason(&r.reason))
        {
            return Err(Reason::UnknownEnum);
        }
        self.reasons
            .check_counts(self.framed, self.accepted, self.rejected, self.quarantined)
    }
}
