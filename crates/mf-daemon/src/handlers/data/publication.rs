//! Candidate checks before broker publication and on reuse. This module
//! accepts only metadata and hashes, never the source or quarantine bytes.
use mf_types::records::{
    Completeness, DataManifest, DataSource, Fraction, NonEmpty, Transform, Validation,
};
use std::fmt;

// JOIN: O4 ManifestSpec. Use the shared record and decoder when available.
pub struct ManifestSpec {
    pub sources: NonEmpty<DataSource>,
    pub transforms: Vec<Transform>,
    pub framing: [u8; 32],
    pub ordered_schema: [u8; 32],
    pub normalization: [u8; 32],
    pub supplied_order: [u8; 32],
    pub tolerance: Fraction,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublicationError {
    Malformed,
    Spec,
    Version,
    Licence,
    Incomplete,
    Eligibility,
    Tolerance,
}

impl fmt::Display for PublicationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Malformed => "Invalid manifest. Check its format, counts and input limits.",
            Self::Spec => "Manifest differs from the approved inputs. Rebuild from the approved specification.",
            Self::Version => "A transform has no version. Record the version used to prepare the data.",
            Self::Licence => "The manifest omits source rights. Supply all inherited licences.",
            Self::Incomplete => "Input ended before completion. Supply all source bytes.",
            Self::Eligibility => "Invalid eligible count. Verify the eligible accepted records.",
            Self::Tolerance => "Too many quarantined rows. Inspect the validation report before retrying.",
        })
    }
}
impl std::error::Error for PublicationError {}

pub(super) fn check_spec(
    spec: &ManifestSpec,
    manifest: &DataManifest,
) -> Result<(), PublicationError> {
    if spec.sources != manifest.sources
        || spec.transforms != manifest.transforms
        || spec.framing != manifest.framing
        || spec.ordered_schema != manifest.ordered_schema
        || spec.normalization != manifest.normalization
        || spec.supplied_order != manifest.supplied_order
        || spec.tolerance != manifest.validation.tolerance
    {
        return Err(PublicationError::Spec);
    }
    if spec.transforms.iter().any(|step| step.version.is_empty()) {
        return Err(PublicationError::Version);
    }
    for source in &spec.sources.0 {
        let licence = source.licence.ok_or(PublicationError::Licence)?;
        if manifest.licence_set.0.binary_search(&licence).is_err() {
            return Err(PublicationError::Licence);
        }
    }
    Ok(())
}

/// The canonical decoder has checked totals, reasons, quarantine presence
/// and the fraction. Reject incomplete and ineligible inputs independently.
pub(super) fn check_publishable(v: &Validation, eligible: u64) -> Result<(), PublicationError> {
    if v.completeness != Completeness::Complete {
        return Err(PublicationError::Incomplete);
    }
    if v.framed == 0 || eligible == 0 || eligible > v.accepted {
        return Err(PublicationError::Eligibility);
    }
    if u128::from(v.quarantined) * u128::from(v.tolerance.denominator)
        > u128::from(v.tolerance.numerator) * u128::from(v.framed)
    {
        return Err(PublicationError::Tolerance);
    }
    Ok(())
}

/// Decode under the call's limits. This neither publishes the candidate nor
/// authorizes a read. The caller must resolve its evidence and current rights.
pub fn read_candidate(
    spec: &ManifestSpec,
    bytes: &[u8],
    eligible: u64,
    limit: usize,
    depth: usize,
) -> Result<DataManifest, PublicationError> {
    let manifest =
        DataManifest::decode(bytes, limit, depth).map_err(|_| PublicationError::Malformed)?;
    check_spec(spec, &manifest)?;
    check_publishable(&manifest.validation, eligible)?;
    Ok(manifest)
}
